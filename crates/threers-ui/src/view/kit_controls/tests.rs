use super::*;
use crate::input::{Event, Input, PointerButton};
use crate::view::View;
use crate::{FixedWidthText, Ui};

#[derive(Default)]
struct S {
    n: i32,
    on: bool,
    picked: Option<usize>,
}

struct H {
    ui: Ui,
    input: Input<S>,
    s: S,
    width: f32,
}

impl H {
    fn new(width: f32, els: Vec<El<S>>) -> H {
        let mut h = H {
            ui: Ui::new(),
            input: Input::new(),
            s: S::default(),
            width,
        };
        let root = h.ui.root();
        let mut v = View::new(&mut h.ui, root, "display: flex; flex-direction: column");
        v.update_with(&mut h.ui, &mut h.input, &h.s, els);
        h.layout();
        h
    }
    fn layout(&mut self) {
        self.ui.layout(self.width, 400.0, &mut FixedWidthText(7.0));
    }
    fn find(&self, role: Role, name: &str) -> crate::AccessNode {
        self.ui
            .accessibility_tree()
            .into_iter()
            .find(|n| n.role == role && n.name == name)
            .unwrap_or_else(|| panic!("no {role:?} {name:?}"))
    }
    fn press(&mut self, role: Role, name: &str) {
        let r = self.ui.rect(self.find(role, name).id);
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let button = PointerButton::Primary;
        for e in [
            Event::PointerDown { x, y, button },
            Event::PointerUp { x, y, button },
        ] {
            self.input.dispatch(&mut self.ui, &mut self.s, e);
        }
        self.layout();
    }
}

#[test]
fn a_stepper_steps_and_stops_at_an_end() {
    let mut h = H::new(
        300.0,
        vec![stepper(
            "5 min",
            ("Less", "More"),
            None,
            Some(Box::new(|s: &mut S| s.n += 1)),
        )],
    );
    assert!(h.find(Role::Button, "Less").disabled);
    h.press(Role::Button, "Less");
    assert_eq!(h.s.n, 0);
    h.press(Role::Button, "More");
    assert_eq!(h.s.n, 1);
}

#[test]
fn a_checkbox_says_and_flips_its_state() {
    let mut h = H::new(
        300.0,
        vec![checkbox("Keep", true, |s: &mut S, on| s.on = !on)],
    );
    assert_eq!(h.find(Role::Checkbox, "Keep").checked, Some(true));
    h.press(Role::Checkbox, "Keep");
    assert!(h.s.on, "asked to be off");
}

#[test]
fn a_chip_is_removed_by_its_cross_alone() {
    let mut h = H::new(
        300.0,
        vec![chip("focus", "Remove focus", |s: &mut S| s.n += 1)],
    );
    h.press(Role::Button, "Remove focus");
    assert_eq!(h.s.n, 1);
}

#[test]
fn a_picker_menu_shows_the_choice_and_opens_the_rest() {
    let options: Vec<String> = ["One", "Two", "Three"].map(String::from).into();
    let mut h = H::new(
        300.0,
        vec![picker_menu("Count", options, Some(1), |s: &mut S, i| {
            s.picked = Some(i)
        })],
    );
    assert_eq!(
        h.find(Role::ComboBox, "Count").value.as_deref(),
        Some("Two")
    );
    h.press(Role::ComboBox, "Count");
    h.press(Role::MenuItem, "Three");
    assert_eq!(h.s.picked, Some(2));
}

#[test]
fn a_setting_row_wraps_its_control_where_it_is_narrow() {
    let row = || {
        vec![setting_row(
            "Interval",
            "How often",
            stepper("5", ("Less", "More"), None, Some(Box::new(|_: &mut S| {}))),
        )]
    };
    let wide = H::new(500.0, row());
    let r = wide.ui.rect(wide.find(Role::Button, "More").id);
    assert!(r.x > 400.0 && r.y < 30.0, "{r:?}");
    let narrow = H::new(240.0, row());
    let r = narrow.ui.rect(narrow.find(Role::Button, "More").id);
    assert!(r.x < 200.0 && r.y > 40.0, "{r:?}");
}

#[test]
fn notices_are_said() {
    let h = H::new(
        300.0,
        vec![
            callout("It broke", Tint::Destructive),
            callout("Mind this", Tint::Warning),
        ],
    );
    h.find(Role::Alert, "It broke");
    h.find(Role::Status, "Mind this");
}

#[test]
fn an_empty_state_offers_the_way_on() {
    let mut h = H::new(
        400.0,
        vec![empty_state(
            r#"<path d="M4 4h16"/>"#,
            "Nothing yet",
            "Add one",
            Some(("Add".into(), Box::new(|s: &mut S| s.n = 9))),
        )],
    );
    h.press(Role::Button, "Add");
    assert_eq!(h.s.n, 9);
}

#[test]
fn a_gauge_says_how_far() {
    for v in [0.0, 0.3, 0.8, 1.0, 7.0] {
        let h = H::new(300.0, vec![gauge(v, "Goal", format!("{v}"), 120.0)]);
        let n = h.find(Role::ProgressBar, "Goal");
        assert_eq!(n.range.map(|r| r.now), Some(v.min(1.0)));
        assert_eq!(h.ui.rect(n.id).width, 120.0);
    }
}

#[test]
fn a_grids_columns_line_up() {
    let h = H::new(
        400.0,
        vec![grid(
            2,
            (10.0, 4.0),
            ["a", "1", "bb", "22222"].map(text::<S>),
        )],
    );
    let x = |t: &str| h.ui.rect(h.find(Role::StaticText, t).id).x;
    assert_eq!(x("1"), x("22222"));
    assert_eq!(x("a"), x("bb"));
    assert!(x("1") > 300.0);
}

#[test]
fn what_loads_is_said_once() {
    let h = H::new(300.0, vec![redacted(3, "Loading…")]);
    h.find(Role::Status, "Loading…");
    assert_eq!(
        h.ui.accessibility_tree()
            .iter()
            .filter(|n| n.role == Role::Image)
            .count(),
        0
    );
}

#[test]
fn what_is_at_a_width_shows_from_it_on_and_survives_updates() {
    let els = |colour| {
        vec![text::<S>("Wide")
            .css("display: none")
            .foreground(colour)
            .at_width(300.0, "display: block")]
    };
    let mut ui = Ui::new();
    let (mut input, s) = (Input::new(), S::default());
    let root = ui.root();
    let mut v = View::new(
        &mut ui,
        root,
        "display: flex; flex-direction: column; align-self: stretch; width: 100%",
    );
    let shown = |ui: &Ui| {
        ui.accessibility_tree()
            .iter()
            .any(|n| n.name == "Wide" && ui.rect(n.id).width > 0.0)
    };
    for colour in [Token::Text, Token::Accent] {
        v.update_with(&mut ui, &mut input, &s, els(colour));
        ui.layout(200.0, 100.0, &mut FixedWidthText(7.0));
        assert!(!shown(&ui), "narrow");
        ui.layout(400.0, 100.0, &mut FixedWidthText(7.0));
        assert!(shown(&ui), "wide");
    }
}

#[test]
fn a_menu_closes_when_its_button_goes() {
    let options: Vec<String> = ["One", "Two"].map(String::from).into();
    let mut ui = Ui::new();
    let (mut input, mut s) = (Input::new(), S::default());
    let root = ui.root();
    let mut v = View::new(&mut ui, root, "display: flex");
    v.update_with(
        &mut ui,
        &mut input,
        &s,
        vec![picker_menu("Count", options, Some(0), |_: &mut S, _| {})],
    );
    ui.layout(300.0, 300.0, &mut FixedWidthText(7.0));
    let open = |ui: &Ui| ui.accessibility_tree().iter().any(|n| n.role == Role::Menu);
    let id = ui
        .accessibility_tree()
        .iter()
        .find(|n| n.role == Role::ComboBox)
        .unwrap()
        .id;
    let r = ui.rect(id);
    let (x, y) = (r.x + 5.0, r.y + 5.0);
    let button = PointerButton::Primary;
    input.dispatch(&mut ui, &mut s, Event::PointerDown { x, y, button });
    input.dispatch(&mut ui, &mut s, Event::PointerUp { x, y, button });
    assert!(open(&ui));
    v.update_with(&mut ui, &mut input, &s, vec![]);
    input.tick(&mut ui, &mut s, 1.0);
    assert!(!open(&ui));
}
