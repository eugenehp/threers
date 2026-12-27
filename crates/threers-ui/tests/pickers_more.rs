//! Times, wheels, suggestions and files: worked by pointer and keys, and
//! read as assistive technology reads them.

use threers_ui::a11y::Popup;
use threers_ui::fields::tag_input;
use threers_ui::files::drop_zone;
use threers_ui::input::{DroppedFile, Event, Input};
use threers_ui::suggest::{combo_box, suggestions};
use threers_ui::time::{time_field, time_wheels, wheel_picker, Time, WHEEL_ROW};
use threers_ui::{binding, FixedWidthText, NodeId, Role, Ui};

fn layout(ui: &mut Ui) {
    ui.layout(500.0, 400.0, &mut FixedWidthText(7.0));
}

fn node(ui: &Ui, id: NodeId) -> threers_ui::a11y::AccessNode {
    ui.accessibility_tree()
        .into_iter()
        .find(|a| a.id == id)
        .expect("in the tree")
}

#[derive(Default)]
struct S {
    time: Time,
    pick: usize,
    city: String,
    tags: Vec<String>,
    files: Vec<String>,
}

#[test]
fn a_time_field_steps_types_and_moves_between_pieces() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        time: Time::new(23, 58),
        ..S::default()
    };
    let root = ui.root();
    let f = time_field(
        &mut ui,
        &mut input,
        &s,
        root,
        "Start",
        binding!(|s: S| s.time),
        true,
    );
    layout(&mut ui);
    assert!(f.period.is_none(), "a 24-hour clock has no AM or PM");
    input.set_focus(&mut ui, &mut s, Some(f.minutes));
    input.simulate_keystrokes(&mut ui, &mut s, "up up").unwrap();
    assert_eq!(
        s.time,
        Time::new(23, 0),
        "round past the end, the hour left alone"
    );
    input
        .simulate_keystrokes(&mut ui, &mut s, "left up")
        .unwrap();
    assert_eq!(s.time, Time::new(0, 0));
    // Two digits; a 3 can begin no hour past 23, so it waits for a second.
    input.simulate_keystrokes(&mut ui, &mut s, "1 7").unwrap();
    assert_eq!(s.time.hour, 17);
    assert_eq!(input.focused(), Some(f.minutes), "on to the minutes");
    // A 7 cannot begin two-digit minutes past 59: taken at once.
    input.simulate_keystrokes(&mut ui, &mut s, "7").unwrap();
    assert_eq!(s.time, Time::new(17, 7));
    input.tick(&mut ui, &mut s, 0.0);
    layout(&mut ui);
    let tree = ui.accessibility_tree();
    let field = tree.iter().find(|a| a.id == f.field).unwrap();
    assert_eq!(field.value.as_deref(), Some("17:07"));
    let mins = tree.iter().find(|a| a.id == f.minutes).unwrap();
    assert_eq!(mins.role, Role::SpinButton);
    assert_eq!(
        mins.range.map(|r| (r.min, r.max, r.now)),
        Some((0.0, 59.0, 7.0))
    );
}

#[test]
fn a_twelve_hour_field_has_am_and_pm() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        time: Time::new(0, 15),
        ..S::default()
    };
    let root = ui.root();
    let f = time_field(
        &mut ui,
        &mut input,
        &s,
        root,
        "Alarm",
        binding!(|s: S| s.time),
        false,
    );
    layout(&mut ui);
    assert_eq!(ui.text_content(f.hours), "12", "midnight is 12 AM");
    input.set_focus(&mut ui, &mut s, Some(f.period.unwrap()));
    input.simulate_keystrokes(&mut ui, &mut s, "p").unwrap();
    assert_eq!(s.time, Time::new(12, 15));
    input.simulate_keystrokes(&mut ui, &mut s, "up").unwrap();
    assert_eq!(s.time, Time::new(0, 15), "up flips the half of the day");
    input.set_focus(&mut ui, &mut s, Some(f.hours));
    input.simulate_keystrokes(&mut ui, &mut s, "9").unwrap();
    assert_eq!(s.time, Time::new(9, 15), "a 9 is an hour by itself");
    input.tick(&mut ui, &mut s, 0.0);
    assert_eq!(node(&ui, f.field).value.as_deref(), Some("9:15 AM"));
}

#[test]
fn a_wheel_settles_on_a_choice_and_follows_the_state() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let names: Vec<String> = (0..20).map(|i| format!("Item {i}")).collect();
    let w = wheel_picker(
        &mut ui,
        &mut input,
        &s,
        root,
        "Item",
        names,
        binding!(|s: S| s.pick),
        120.0,
    );
    layout(&mut ui);
    input.tick(&mut ui, &mut s, 0.0);
    // Turned by the wheel to between choices: it settles on the nearest.
    let r = ui.rect(w.wheel);
    let (x, y) = (r.x + 40.0, r.y + r.height / 2.0);
    input.dispatch(
        &mut ui,
        &mut s,
        Event::Wheel {
            x,
            y,
            dx: 0.0,
            dy: WHEEL_ROW * 3.4,
        },
    );
    // It eases there, then settles.
    for k in 1..=40 {
        layout(&mut ui);
        input.tick(&mut ui, &mut s, k as f64 / 60.0);
    }
    layout(&mut ui);
    assert_eq!(s.pick, 3);
    assert_eq!(ui.style(w.column).scroll_top, WHEEL_ROW * 3.0);
    // The keys step it; the state turns it.
    input.set_focus(&mut ui, &mut s, Some(w.wheel));
    input
        .simulate_keystrokes(&mut ui, &mut s, "down down")
        .unwrap();
    assert_eq!(s.pick, 5);
    s.pick = 12;
    input.tick(&mut ui, &mut s, 1.0);
    assert_eq!(ui.style(w.column).scroll_top, WHEEL_ROW * 12.0);
    let n = node(&ui, w.wheel);
    assert_eq!(
        (n.role, n.value.as_deref()),
        (Role::SpinButton, Some("Item 12"))
    );
    // A click on a choice turns it there.
    layout(&mut ui);
    let r = ui.rect(w.wheel);
    input.click(&mut ui, &mut s, r.x + 40.0, r.y + WHEEL_ROW * 3.5);
    input.tick(&mut ui, &mut s, 1.1);
    assert_eq!(s.pick, 13, "the row under the lens");
}

#[test]
fn time_wheels_change_one_part_each() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        time: Time::new(14, 20),
        ..S::default()
    };
    let root = ui.root();
    let row = time_wheels(
        &mut ui,
        &mut input,
        &s,
        root,
        "Wake",
        binding!(|s: S| s.time),
        false,
        5,
    );
    layout(&mut ui);
    input.tick(&mut ui, &mut s, 0.0);
    let wheels: Vec<NodeId> = ui.children(row).to_vec();
    assert_eq!(wheels.len(), 3);
    let values: Vec<String> = wheels
        .iter()
        .map(|&w| node(&ui, w).value.unwrap_or_default())
        .collect();
    assert_eq!(values, ["2", "20", "PM"]);
    input.set_focus(&mut ui, &mut s, Some(wheels[1]));
    input.simulate_keystrokes(&mut ui, &mut s, "down").unwrap();
    assert_eq!(s.time, Time::new(14, 25), "minutes in steps of five");
    input.set_focus(&mut ui, &mut s, Some(wheels[2]));
    input.simulate_keystrokes(&mut ui, &mut s, "up").unwrap();
    assert_eq!(s.time, Time::new(2, 25));
}

#[test]
fn a_combo_box_offers_picks_and_takes_free_text() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let cities = ["Lisbon", "London", "Lyon", "Paris"]
        .map(String::from)
        .to_vec();
    let c = combo_box(
        &mut ui,
        &mut input,
        &s,
        root,
        "City",
        binding!(|s: S| s.city),
        cities,
    );
    layout(&mut ui);
    input.set_focus(&mut ui, &mut s, Some(c.field));
    input.simulate_keystrokes(&mut ui, &mut s, "l").unwrap();
    layout(&mut ui);
    assert_eq!(c.shown(&ui), ["Lisbon", "London", "Lyon"]);
    let f = node(&ui, c.field);
    assert_eq!(
        (f.role, f.has_popup, f.expanded),
        (Role::ComboBox, Some(Popup::ListBox), Some(true))
    );
    let list = c.suggestions.list(&ui).unwrap();
    assert_eq!(f.controls, [list]);
    // The highlight is the field's active descendant; focus stays put.
    input.simulate_keystrokes(&mut ui, &mut s, "down").unwrap();
    let f = node(&ui, c.field);
    let opt = node(&ui, f.active_descendant.unwrap());
    assert_eq!(
        (opt.role, opt.name.as_str(), opt.selected),
        (Role::Option, "Lisbon", Some(true))
    );
    assert_eq!(input.focused(), Some(c.field));
    // Escape closes it until the text changes.
    input
        .simulate_keystrokes(&mut ui, &mut s, "escape")
        .unwrap();
    assert!(c.shown(&ui).is_empty());
    input.simulate_keystrokes(&mut ui, &mut s, "y").unwrap();
    assert_eq!(c.shown(&ui), ["Lyon"]);
    // A click picks without taking focus from the field.
    layout(&mut ui);
    let row = ui.children(c.suggestions.list(&ui).unwrap())[0];
    let r = ui.rect(row);
    input.click(&mut ui, &mut s, r.x + 5.0, r.y + 5.0);
    assert_eq!(s.city, "Lyon");
    assert!(
        c.shown(&ui).is_empty(),
        "exactly what is typed: nothing to offer"
    );
    assert_eq!(input.focused(), Some(c.field));
    // Anything can be typed. (`secondary`: select-all is Cmd-A on a Mac and
    // Ctrl-A elsewhere, as the field reads it.)
    input
        .simulate_keystrokes(&mut ui, &mut s, "secondary-a b e r n")
        .unwrap();
    assert_eq!(s.city, "bern");
    assert!(c.shown(&ui).is_empty());
    assert_eq!(node(&ui, c.field).expanded, Some(false));
}

#[test]
fn a_tag_field_takes_suggestions_as_tags() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let field = tag_input(
        &mut ui,
        &mut input,
        &s,
        root,
        "Tags",
        "Remove",
        binding!(|s: S| s.tags),
    );
    let known = ["rust", "ruby", "wasm"].map(String::from).to_vec();
    let tags = binding!(|s: S| s.tags);
    let sug = suggestions(
        &mut ui,
        &mut input,
        field,
        move |s: &S, q: &str| {
            threers_ui::suggest::rank(q, &known)
                .into_iter()
                .filter(|k| !q.is_empty() && !s.tags.contains(k))
                .collect()
        },
        move |s, _, picked| {
            let mut t = tags.get(s);
            t.push(picked.to_owned());
            tags.set(s, t);
            Some(String::new())
        },
    );
    layout(&mut ui);
    input.set_focus(&mut ui, &mut s, Some(field));
    input.simulate_keystrokes(&mut ui, &mut s, "r u").unwrap();
    assert_eq!(sug.shown(&ui), ["rust", "ruby"]);
    input
        .simulate_keystrokes(&mut ui, &mut s, "down down enter")
        .unwrap();
    assert_eq!(s.tags, ["ruby"]);
    assert!(sug.shown(&ui).is_empty(), "the field emptied");
    input.simulate_keystrokes(&mut ui, &mut s, "r").unwrap();
    assert_eq!(
        sug.shown(&ui),
        ["rust"],
        "a tag already there is not offered"
    );
}

#[test]
fn a_drop_zone_lights_takes_what_it_accepts_and_browses() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let z = drop_zone(
        &mut ui,
        &mut input,
        root,
        "Photos",
        vec![".png".into(), "image/jpeg".into()],
        false,
        |s: &mut S, _, files| s.files.extend(files.iter().map(|f| f.name.clone())),
    );
    layout(&mut ui);
    input.tick(&mut ui, &mut s, 0.0);
    let r = ui.rect(z.zone);
    let inside = (r.x + 10.0, r.y + 10.0);
    // Lit while files are over it.
    input.set_files_over(Some(inside));
    input.tick(&mut ui, &mut s, 0.1);
    assert_eq!(input.files_over(&ui), Some(z.zone));
    assert_eq!(
        ui.style(z.zone).border_color,
        ui.token(threers_ui::environment::Token::Accent)
    );
    input.set_files_over(None);
    // One file of those dropped that it accepts; the others turned away.
    let files = [
        DroppedFile::new("a.PNG", 1, ""),
        DroppedFile::new("b.jpg", 1, "image/jpeg"),
        DroppedFile::new("c.txt", 1, "text/plain"),
    ];
    input.drop_files(&mut ui, &mut s, inside.0, inside.1, &files);
    input.tick(&mut ui, &mut s, 0.2);
    assert_eq!(s.files, ["a.PNG"], "one at a time: the first accepted");
    assert_eq!(ui.text_content(z.message), "2 files were not accepted");
    // Browse: the host is asked, and what it picks arrives the same way.
    input.set_focus(&mut ui, &mut s, Some(z.zone));
    input.simulate_keystrokes(&mut ui, &mut s, "enter").unwrap();
    let asked = input.take_file_requests();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].target, asked[0].multiple), (z.zone, false));
    assert!(input.deliver_files(
        &mut ui,
        &mut s,
        z.zone,
        &[DroppedFile::new("d.jpg", 3, "image/jpeg")]
    ));
    assert_eq!(s.files, ["a.PNG", "d.jpg"]);
}

#[test]
fn accept_lists_read_as_html_reads_them() {
    let png = DroppedFile::new("Cat.PNG", 1, "image/png");
    assert!(png.accepted_by(&[]));
    assert!(png.accepted_by(&[".png".into()]));
    assert!(png.accepted_by(&["image/*".into()]));
    assert!(!png.accepted_by(&["video/*".into(), ".jpg".into()]));
}

#[test]
fn a_date_and_a_time_pick_together() {
    use threers_ui::time::date_time_picker;
    use threers_ui::view::{CalendarWords, Day};
    #[derive(Default)]
    struct E {
        day: Option<Day>,
        at: Time,
    }
    let mut ui = Ui::new();
    let mut input: Input<E> = Input::new();
    let mut s = E::default();
    let root = ui.root();
    let today = Day::new(2026, 12, 22).unwrap();
    let (group, date, time) = date_time_picker(
        &mut ui,
        &mut input,
        &s,
        root,
        "Starts",
        binding!(|s: E| s.day),
        binding!(|s: E| s.at),
        today,
        CalendarWords::default(),
        true,
    );
    layout(&mut ui);
    let g = node(&ui, group);
    assert_eq!((g.role, g.name.as_str()), (Role::Group, "Starts"));
    assert_eq!(node(&ui, date).name, "Starts, date");
    // Opened, the keys onto a day (with none yet, the month's first), taken.
    input.set_focus(&mut ui, &mut s, Some(date));
    let mut t = 0.0;
    for k in ["enter", "right", "enter"] {
        input.simulate_keystrokes(&mut ui, &mut s, k).unwrap();
        t += 0.1;
        input.tick(&mut ui, &mut s, t);
        layout(&mut ui);
    }
    assert_eq!(s.day, Day::new(2026, 12, 1));
    input.set_focus(&mut ui, &mut s, Some(time.hours));
    input.simulate_keystrokes(&mut ui, &mut s, "9 3 0").unwrap();
    assert_eq!(s.at, Time::new(9, 30));
}
